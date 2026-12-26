//! A minimal, bounded `.zip` reader for LUT packs: stored and deflated entries only, no zip64,
//! no encryption. Only LUT files are extracted, into a directory of the caller's choosing, under
//! names rebuilt from a restricted character set (a hostile archive cannot write elsewhere). A LUT
//! entry that is left out is reported with the reason, like a file of a folder.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::names::Names;
use super::{MAX_DEPTH, MAX_FILES, MAX_LUT_BYTES, is_lut};

const EOCD_SIG: u32 = 0x0605_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
/// Largest central directory read (tens of thousands of entries with long names).
const MAX_CENTRAL_BYTES: u64 = 16 << 20;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

struct Entry {
    name: String,
    method: u16,
    flags: u16,
    compressed: u64,
    offset: u64,
}

fn central_directory(f: &mut fs::File) -> Result<Vec<Entry>, String> {
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let tail = len.min(66_000);
    f.seek(SeekFrom::Start(len - tail)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; tail as usize];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let at = (0..buf.len().saturating_sub(21)).rev().find(|&i| u32_at(&buf, i) == Some(EOCD_SIG)).ok_or("not a zip file")?;
    let (count, size, offset) = (u16_at(&buf, at + 10), u32_at(&buf, at + 12), u32_at(&buf, at + 16));
    let (Some(count), Some(size), Some(offset)) = (count, size, offset) else { return Err("damaged zip file".into()) };
    if count == u16::MAX || size == u32::MAX || offset == u32::MAX {
        return Err("zip64 archives are not supported".into());
    }
    if u64::from(size) > MAX_CENTRAL_BYTES || u64::from(offset) + u64::from(size) > len {
        return Err("damaged zip file".into());
    }
    f.seek(SeekFrom::Start(u64::from(offset))).map_err(|e| e.to_string())?;
    let mut cd = vec![0u8; size as usize];
    f.read_exact(&mut cd).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    let mut p = 0usize;
    // Bounded by MAX_CENTRAL_BYTES: an entry takes at least 46 bytes of it.
    while u32_at(&cd, p) == Some(CENTRAL_SIG) {
        let (flags, method) = (u16_at(&cd, p + 8).unwrap_or(0), u16_at(&cd, p + 10).unwrap_or(0));
        let compressed = u64::from(u32_at(&cd, p + 20).unwrap_or(0));
        let (n, x, c) = (u16_at(&cd, p + 28).unwrap_or(0) as usize, u16_at(&cd, p + 30).unwrap_or(0) as usize, u16_at(&cd, p + 32).unwrap_or(0) as usize);
        let offset = u64::from(u32_at(&cd, p + 42).unwrap_or(0));
        let name = cd.get(p + 46..p + 46 + n).map(|b| String::from_utf8_lossy(b).into_owned()).ok_or("damaged zip file")?;
        entries.push(Entry { name, method, flags, compressed, offset });
        p += 46 + n + x + c;
    }
    // Fewer than announced: the rest would go missing without a word.
    if entries.len() < usize::from(count) {
        return Err("damaged zip file".into());
    }
    Ok(entries)
}

/// The components of the LUT entry `name`, or why its path cannot be used. `None` for what a folder
/// install passes over too: other files, directories, and hidden or `__MACOSX` entries.
fn lut_parts(name: &str) -> Option<Result<Vec<String>, String>> {
    let norm = name.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').collect();
    let dots = |p: &str| p == "." || p == "..";
    if norm.ends_with('/') || !is_lut(Path::new(&norm)) || parts.iter().any(|p| *p == "__MACOSX" || (p.starts_with('.') && !dots(p))) {
        return None;
    }
    if norm.contains(':') || parts.iter().any(|p| p.is_empty() || dots(p)) {
        return Some(Err("its path in the archive is not a plain relative one".into()));
    }
    if parts.len() > MAX_DEPTH + 1 {
        return Some(Err(format!("more than {MAX_DEPTH} folders deep")));
    }
    Some(Ok(parts.into_iter().map(str::to_string).collect()))
}

/// The unpacked bytes of `e`, or why it is left out. `used` grows by what was unpacked, also for an
/// entry that turns out too large, so the budget bounds the work and not only the result.
fn unpack(f: &mut fs::File, e: &Entry, used: &mut u64) -> Result<Vec<u8>, String> {
    let damaged = || "damaged zip entry".to_string();
    let too_large = || format!("file too large (over {MAX_LUT_BYTES} bytes)");
    if e.flags & 1 != 0 {
        return Err("encrypted zip entry".into());
    }
    if e.compressed > MAX_LUT_BYTES {
        return Err(too_large());
    }
    let mut head = [0u8; 30];
    f.seek(SeekFrom::Start(e.offset)).map_err(|_| damaged())?;
    f.read_exact(&mut head).map_err(|_| damaged())?;
    if u32_at(&head, 0) != Some(LOCAL_SIG) {
        return Err(damaged());
    }
    let skip = i64::from(u16_at(&head, 26).unwrap_or(0)) + i64::from(u16_at(&head, 28).unwrap_or(0));
    f.seek(SeekFrom::Current(skip)).map_err(|_| damaged())?;
    let raw = f.by_ref().take(e.compressed);
    let mut data = Vec::new();
    let read = match e.method {
        0 => raw.take(MAX_LUT_BYTES + 1).read_to_end(&mut data),
        8 => flate2::read::DeflateDecoder::new(raw).take(MAX_LUT_BYTES + 1).read_to_end(&mut data),
        m => return Err(format!("unsupported zip compression ({m})")),
    };
    *used = used.saturating_add(data.len() as u64);
    read.map_err(|_| damaged())?;
    if data.len() as u64 > MAX_LUT_BYTES { Err(too_large()) } else { Ok(data) }
}

/// Extract the LUT files of the archive `zip` into `dest` (created) and return the LUT entries left
/// out, as `(path in the archive, reason)`. `budget` bounds the total extracted size; going over it
/// refuses with the library-size message for `cap`. `progress` returns `false` to cancel.
pub(super) fn extract(zip: &Path, dest: &Path, budget: u64, cap: u64, progress: &mut dyn FnMut(f32, &str) -> bool) -> Result<Vec<(String, String)>, String> {
    let shown = zip.display();
    let mut f = fs::File::open(zip).map_err(|e| format!("{shown}: {e}"))?;
    let len = f.metadata().map_err(|e| format!("{shown}: {e}"))?.len();
    let entries = central_directory(&mut f).map_err(|e| format!("{shown}: {e}"))?;
    let (mut wanted, mut skipped) = (Vec::new(), Vec::new());
    for e in &entries {
        match lut_parts(&e.name) {
            Some(Ok(parts)) => wanted.push((e, parts)),
            Some(Err(why)) => skipped.push((e.name.clone(), why)),
            None => {}
        }
    }
    if wanted.is_empty() && skipped.is_empty() {
        return Err(format!("no .cube, .3dl or .look files found in {shown}"));
    }
    if wanted.len() > MAX_FILES {
        return Err(format!("more than {MAX_FILES} LUT files in {shown}"));
    }
    // Entries that share their data (a zip bomb) add up to more than the archive holds.
    if wanted.iter().fold(0u64, |sum, (e, _)| sum.saturating_add(e.compressed)) > len {
        return Err(format!("{shown}: damaged zip file"));
    }
    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let (mut used, mut names, mut written) = (0u64, Names::default(), 0usize);
    for (i, (e, parts)) in wanted.iter().enumerate() {
        if !progress(i as f32 / wanted.len() as f32 * 0.5, &e.name) {
            return Err("cancelled".into());
        }
        let data = unpack(&mut f, e, &mut used);
        if used > budget {
            return Err(super::budget::grow_error(cap));
        }
        let data = match data {
            Ok(data) => data,
            Err(why) => {
                skipped.push((e.name.clone(), why));
                continue;
            }
        };
        let path = names.claim(parts).split('/').fold(dest.to_path_buf(), |p, part| p.join(part));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|er| format!("{}: {er}", parent.display()))?;
        }
        fs::write(&path, &data).map_err(|er| format!("{}: {er}", path.display()))?;
        written += 1;
    }
    match skipped.first() {
        Some((file, why)) if written == 0 => Err(format!("none of the {} LUT files in {shown} can be used (first problem: {file}: {why})", skipped.len())),
        _ => Ok(skipped),
    }
}
