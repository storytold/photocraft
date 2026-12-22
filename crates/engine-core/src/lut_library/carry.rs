//! Replacing a pack keeps what its install did not put there. Each pack has a hidden `.installed`
//! file: the content hash and path of every file the install wrote. A file of the old pack that is
//! not in it, or no longer has that content (added or edited by hand), is copied into the new pack
//! before the swap. A pack without the file keeps everything. `.hashes` cannot tell the two apart,
//! because it is rebuilt from whatever is in the pack.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::hashes::{self, HASH_FILE};

const MANIFEST: &str = ".installed";

/// Record in `dir` the files an install wrote, as `(content hash, path in the pack)`.
pub(super) fn write_manifest(dir: &Path, installed: &[(String, String)]) {
    let text: String = installed.iter().map(|(hash, file)| format!("{hash}\t{file}\n")).collect();
    // Without it the next replace keeps every file of this pack, which loses nothing.
    let _ = super::write_atomic(&dir.join(MANIFEST), text.as_bytes());
}

/// `path in the pack → content hash` of the files the pack's install wrote.
fn read_manifest(dir: &Path) -> HashMap<String, String> {
    let text = fs::read_to_string(dir.join(MANIFEST)).unwrap_or_default();
    text.lines().filter_map(|l| l.split_once('\t')).map(|(hash, file)| (file.to_string(), hash.to_string())).collect()
}

/// Whether `name`, directly in a pack, is one of the library's own records.
fn is_record(name: &str) -> bool {
    [HASH_FILE, MANIFEST].iter().any(|r| name.strip_prefix(r).is_some_and(|rest| rest.is_empty() || rest.starts_with(".tmp-")))
}

/// `rel` as the library spells paths inside a pack.
fn pack_id(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// `rel` with ` n` after its file stem.
fn numbered(rel: &Path, n: u32) -> PathBuf {
    let mut name = rel.file_stem().unwrap_or_default().to_os_string();
    name.push(format!(" {n}"));
    if let Some(ext) = rel.extension() {
        name.push(".");
        name.push(ext);
    }
    rel.with_file_name(name)
}

/// Where in `stage` the file `rel` with content `hash` can go: its own path, else a numbered one.
/// `None` when the same content is already at one of them. The disk is asked, so names that differ
/// only by case count as the same where they are.
fn free_path(stage: &Path, rel: &Path, hash: &str) -> std::io::Result<Option<PathBuf>> {
    let (mut target, mut n) = (rel.to_path_buf(), 2);
    while let Ok(there) = fs::symlink_metadata(stage.join(&target)) {
        if there.is_file() && hashes::hash_file(&stage.join(&target))? == hash {
            return Ok(None);
        }
        target = numbered(rel, n);
        n += 1;
    }
    Ok(Some(target))
}

/// Copy into `stage` every file of the installed pack `old` that its install did not write, and
/// return their paths in the new pack. More than `room` bytes, a link, or anything that cannot be
/// read is an error: the caller must then leave the old pack alone.
pub(super) fn carry_over(old: &Path, stage: &Path, room: u64, cap: u64, keep_going: &mut dyn FnMut() -> bool) -> Result<Vec<String>, String> {
    let written = read_manifest(old);
    let (mut kept, mut used) = (Vec::new(), 0u64);
    let mut stack = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        let at = old.join(&dir);
        for entry in fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", at.display()))?;
            if !keep_going() {
                return Err("cancelled".into());
            }
            let path = entry.path();
            let fail = |e: std::io::Error| format!("{}: {e}", path.display());
            let rel = dir.join(entry.file_name());
            let kind = entry.file_type().map_err(fail)?;
            if kind.is_dir() {
                stack.push(rel);
                continue;
            }
            if dir.as_os_str().is_empty() && is_record(&entry.file_name().to_string_lossy()) {
                continue;
            }
            if !kind.is_file() {
                return Err(format!("{} is a link, so replacing the pack would lose it; move it out of the pack first", path.display()));
            }
            let hash = hashes::hash_file(&path).map_err(fail)?;
            if written.get(&pack_id(&rel)) == Some(&hash) {
                continue;
            }
            let Some(target) = free_path(stage, &rel, &hash).map_err(fail)? else { continue };
            used = used.saturating_add(entry.metadata().map_err(fail)?.len());
            if used > room {
                return Err(super::budget::grow_error(cap));
            }
            let to = stage.join(&target);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(fail)?;
            }
            fs::copy(&path, &to).map_err(fail)?;
            kept.push(pack_id(&target));
        }
    }
    kept.sort();
    Ok(kept)
}
