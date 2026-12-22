//! A small cache of parsed LUT files, keyed by path, size, modification time and format.
//! Previewing a LUT builds the Color Lookup adjustment again on every frame; this keeps that from
//! reading and parsing the same file each time. The cache holds the parser's own result and the
//! file's bytes (Color Lookup embeds them so a PSD save can write the file as loaded), so whatever
//! the parser learns to report (input domain, size limits) reaches Color Lookup unchanged.
//!
//! shortcut: on a file system with coarse times (FAT: 2 s), an edit that keeps the size within the
//! same tick shows the earlier table until the next edit. Add a content hash to the key if it matters.

use std::sync::{Arc, Mutex, PoisonError};

use craft_cms::lutfile::{self, Format, LutFile};

/// Most tables kept.
const ENTRIES: usize = 6;
/// Tables larger than this many values are not kept.
const MAX_KEPT_VALUES: usize = 4_000_000;

type Key = (String, u64, u64, Option<Format>);

/// One loaded file: the parsed table, the format it was read as and the bytes as read.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub lut: Arc<LutFile>,
    pub format: Format,
    pub bytes: Arc<Vec<u8>>,
}

static CACHE: Mutex<Vec<(Key, Loaded)>> = Mutex::new(Vec::new());

fn key_of(path: &str, format: Option<Format>) -> Option<Key> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
    Some((path.to_string(), meta.len(), mtime, format))
}

/// Read and parse the LUT file `path` with `read` (as `format`, or the format its name and bytes
/// show), or return the cached result when the file is unchanged. Errors read like Color Lookup's
/// own (`can't read <path>`, `<path>: <parse error>`).
pub fn load(path: &str, format: Option<Format>, read: fn(&str) -> Option<Vec<u8>>) -> Result<Loaded, String> {
    let key = key_of(path, format);
    if let Some(k) = &key {
        let cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, hit)) = cache.iter().find(|(c, _)| c == k) {
            return Ok(hit.clone());
        }
    }
    let bytes = read(path).ok_or_else(|| format!("can't read {path}"))?;
    let format = format.unwrap_or_else(|| Format::detect(path, &bytes));
    let lut = Arc::new(lutfile::parse_as(format, &bytes).map_err(|e| format!("{path}: {}", e.0))?);
    let loaded = Loaded { lut, format, bytes: Arc::new(bytes) };
    if let Some(k) = key
        && loaded.lut.data.len() <= MAX_KEPT_VALUES
    {
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        cache.retain(|(c, _)| *c != k);
        cache.insert(0, (k, loaded.clone()));
        cache.truncate(ENTRIES);
    }
    Ok(loaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }

    #[test]
    fn an_unchanged_file_is_parsed_once_and_a_changed_file_is_read_again() {
        let p = std::env::temp_dir().join(format!("photocraft-lutcache-{}.cube", std::process::id()));
        std::fs::write(&p, lutfile::write_cube(&LutFile::identity(3).unwrap())).unwrap();
        let path = p.to_string_lossy().into_owned();
        let (a, b) = (load(&path, None, read).unwrap(), load(&path, None, read).unwrap());
        assert!(Arc::ptr_eq(&a.lut, &b.lut), "the second load comes from the cache");
        assert_eq!(a.format, Format::Cube);
        assert_eq!(*a.bytes, std::fs::read(&p).unwrap(), "the bytes are the file as read");
        std::fs::write(&p, lutfile::write_cube(&LutFile::identity(5).unwrap())).unwrap();
        assert_eq!(load(&path, None, read).unwrap().lut.size, 5, "a changed file is parsed again");
        assert!(load("/nonexistent/x.cube", None, read).unwrap_err().starts_with("can't read"));
        std::fs::write(&p, "not a LUT").unwrap();
        assert!(load(&path, None, read).unwrap_err().contains(&path));
        let _ = std::fs::remove_file(&p);
    }
}
