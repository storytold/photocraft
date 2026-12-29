//! Folders of embedded placements inside saved Edit Contents bundles (#29807).
//! Keep paths in this session only. A native bundle preserves layer IDs, but decoding
//! creates new byte allocations, so rebind the folders only on opening that exact bundle.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::{DocId, Document, LayerContent, LayerId, Session, SmartSource};

type Folders = Arc<HashMap<LayerId, Placement>>;

struct Placement {
    file: Option<String>,
    nested: Option<Folders>,
}

pub(crate) struct SavedOrigins {
    parent: DocId,
    // Save Contents creates a fresh allocation. Copies of that same bundle share its
    // placements. Replacing it breaks the association and undo brings it back.
    bundle: Weak<Vec<u8>>,
    folders: Folders,
}

pub(super) fn save(s: &mut Session, parent: DocId, bundle: &Arc<Vec<u8>>, child: &Document) {
    s.saved_origins.retain(|entry| entry.bundle.strong_count() > 0);
    let files: HashMap<_, _> =
        s.smart_origins.iter().filter(|(doc, ..)| *doc == child.id).map(|(_, contents, file, bytes)| ((*contents, bytes.as_ptr()), file)).collect();
    let nested: HashMap<_, _> = s.saved_origins.iter().filter(|entry| entry.parent == child.id).map(|entry| (entry.bundle.as_ptr(), &entry.folders)).collect();
    if files.is_empty() && nested.is_empty() {
        return;
    }
    let mut folders = HashMap::new();
    for (_, _, layer) in child.walk() {
        let LayerContent::Smart(sm) = &layer.content else { continue };
        let SmartSource::Embedded { bytes, .. } = &sm.source else { continue };
        let held = Arc::as_ptr(bytes);
        let file = files.get(&(sm.contents_id, held)).copied().cloned();
        let nested = nested.get(&held).copied().cloned();
        if file.is_some() || nested.is_some() {
            folders.insert(layer.id, Placement { file, nested });
        }
    }
    if !folders.is_empty() {
        s.saved_origins.push(SavedOrigins { parent, bundle: Arc::downgrade(bundle), folders: Arc::new(folders) });
    }
}

pub(super) fn reopen(s: &mut Session, parent: DocId, bundle: &Arc<Vec<u8>>, index: usize) {
    let Some(saved) = s.saved_origins.iter().find(|entry| entry.parent == parent && std::ptr::eq(entry.bundle.as_ptr(), Arc::as_ptr(bundle))) else {
        return;
    };
    let folders = saved.folders.clone();
    let Some(child) = s.docs.get(index) else { return };
    for (_, _, layer) in child.doc.walk() {
        let Some(placement) = folders.get(&layer.id) else { continue };
        let LayerContent::Smart(sm) = &layer.content else { continue };
        let SmartSource::Embedded { bytes, .. } = &sm.source else { continue };
        if let Some(file) = &placement.file {
            s.smart_origins.push((child.doc.id, sm.contents_id, file.clone(), Arc::downgrade(bytes)));
        }
        if let Some(nested) = &placement.nested {
            s.saved_origins.push(SavedOrigins { parent: child.doc.id, bundle: Arc::downgrade(bytes), folders: nested.clone() });
        }
    }
}

pub(super) fn close(s: &mut Session, id: DocId) {
    s.saved_origins.retain(|entry| entry.parent != id && entry.bundle.strong_count() > 0);
}
