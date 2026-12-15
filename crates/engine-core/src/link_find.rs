//! Linked smart objects keep their files' absolute paths, so moving or renaming a project folder,
//! or opening it on another machine, would leave every link missing (#6608). When a document is
//! opened from a file, a link whose file is gone is looked for below the document's own folder,
//! most specific first: `/old/project/art/logo.png`, linked from `/old/project/design.pcraft`, is
//! found as `<new folder>/art/logo.png`, else `<new folder>/logo.png`. Paths written on Windows
//! (`C:\Users\…\art\logo.png`) match the same way elsewhere, and the other way round.
//!
//! The search stays below the document's folder: no `..`, no drive, root or other prefix
//! component of the stored path is followed, so a document can't use it to reach other files
//! (#2927, #5609, #3837). Only paths are checked here; reading a found file still goes through
//! the usual linked-source reads and their authorization.

use std::path::{Path, PathBuf};

use photocraft_doc::{Document, LayerContent, LayerId, SmartSource};

/// Where the file of `link` may be now that its document lives in `dir`, most specific first:
/// `dir` joined with the last *k* components of `link`, longest first. Empty when `link` has a
/// `.` or `..` component.
fn candidates(dir: &Path, link: &str) -> Vec<PathBuf> {
    let parts: Vec<&str> = link.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| matches!(*p, "." | "..")) {
        return Vec::new();
    }
    // Nothing up to the last component with a `:` (a drive, or a URL-like prefix): on Windows
    // joining one would replace `dir` instead of extending it.
    let start = parts.iter().rposition(|p| p.contains(':')).map_or(0, |i| i + 1);
    (start..parts.len()).map(|i| parts[i..].iter().fold(dir.to_path_buf(), |d, p| d.join(p))).collect()
}

/// The links of `doc` (opened from `doc_path`) whose files are missing but were found below the
/// document's folder: (layer, the file found).
#[cfg(not(target_arch = "wasm32"))]
pub fn moved_links(doc: &Document, doc_path: &str) -> Vec<(LayerId, String)> {
    let Some(dir) = Path::new(doc_path).parent() else { return Vec::new() };
    let mut found = Vec::new();
    for (_, _, l) in doc.walk() {
        let LayerContent::Smart(sm) = &l.content else { continue };
        let SmartSource::Linked { path } = &sm.source else { continue };
        // Empty, still there, or a Photoshop link whose data the PSD itself holds (its uuid).
        if path.is_empty() || photocraft_io::linked::find_linked_file(&doc.metadata, path).is_some() {
            continue;
        }
        // The stored path reaches the file system only as the stored-path policy returns it; a
        // refused one (a network path off the document's share, say) counts as missing.
        if crate::doc_path::resolve_in(path, Some(Path::new(doc_path))).is_ok_and(|p| p.exists()) {
            continue;
        }
        if let Some(file) = candidates(dir, path).into_iter().find(|c| c.is_file())
            && let Some(file) = file.to_str()
        {
            found.push((l.id, file.to_string()));
        }
    }
    found
}

#[cfg(target_arch = "wasm32")]
pub fn moved_links(_: &Document, _: &str) -> Vec<(LayerId, String)> {
    Vec::new()
}

/// Point the links [`moved_links`] found at their files. Returns how many layers changed.
pub fn relink(doc: &mut Document, found: &[(LayerId, String)]) -> usize {
    let mut n = 0;
    for (id, file) in found {
        if let Some(l) = doc.layer_mut(*id)
            && let LayerContent::Smart(sm) = &mut l.content
            && let SmartSource::Linked { path } = &mut sm.source
        {
            *path = file.clone();
            n += 1;
        }
    }
    n
}

/// The links `candidates` offers stay below the folder, most specific first.
#[test]
fn candidates_stay_below_the_folder() {
    let dir = Path::new("/docs");
    assert_eq!(candidates(dir, "/a/b/c.png"), [dir.join("a").join("b").join("c.png"), dir.join("b").join("c.png"), dir.join("c.png")]);
    assert_eq!(candidates(dir, r"D:\x\c.png"), [dir.join("x").join("c.png"), dir.join("c.png")]);
    assert_eq!(candidates(dir, r"\\server\share\c.png").last(), Some(&dir.join("c.png")));
    assert!(candidates(dir, "a/../c.png").is_empty());
    assert!(candidates(dir, "./c.png").is_empty());
}
