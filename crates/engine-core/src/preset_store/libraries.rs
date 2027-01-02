//! Window › Libraries: named libraries of colours, character styles, layer styles and graphics that every document can use
//! (#31322). Like the default type styles they are not held in the session: every call reads and writes the files as they are
//! at that moment.
//!
//! Each library and each item is a file of its own under [`LIBRARIES_DIR`], named by random ids:
//!
//! - `<library>.json`: the library's name and dates;
//! - `<library>.<item>.json`: an item's name, dates and [`Asset`];
//! - `<library>.<item>.pcraft`: the document a graphic keeps its layers in, or the patterns a layer style paints with.
//!
//! So two running programs that change different things write different files, and neither overwrites the other's change.
//! An item counts from the moment its `.json` is there, so its document is written first. Deleting a library marks its file
//! before the items go: an item another program writes meanwhile is taken back, and a deletion that was cut short is finished
//! at the next start. An item with a document is marked the same way, and finished when its library is read next.
//!
//! A file that cannot be read is left alone and reported; the other libraries and items still work. Fields and asset types a
//! newer version wrote are kept when this one rewrites a file.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{MemBackend, PresetBackend, PresetStoreExt};
use crate::presets::styles::StylePreset;
use crate::presets::swatches::SwatchColor;
use crate::{Result, Session};

/// The subdirectory with the libraries.
pub const LIBRARIES_DIR: &str = "libraries";
/// The largest library or item file read or written.
pub const MAX_LIBRARY_RECORD_BYTES: u64 = 4 << 20;
/// The largest document of a graphic, or of a layer style's patterns, read or written.
pub const MAX_LIBRARY_DOCUMENT_BYTES: u64 = 256 << 20;
/// Most libraries.
pub const MAX_LIBRARIES: usize = 1_000;
/// Most items in a library.
pub const MAX_LIBRARY_ITEMS: usize = 10_000;
/// Nothing is added once all libraries together take this much.
pub const MAX_LIBRARIES_BYTES: u64 = 2 << 30;
/// The longest name of a library or an item, in characters.
pub const MAX_LIBRARY_NAME: usize = 255;

const LIBRARY_FORMAT: &str = "photocraft-library";
const ITEM_FORMAT: &str = "photocraft-library-item";
const RECORD: &str = "json";
const DOCUMENT: &str = "pcraft";

/// What a file says that is stored but that the session did not read (see [`PresetBackend::not_loaded`]).
const NOT_LOADED: &str = "is stored but could not be loaded this time; reload to use or remove it";

/// What an item of a library is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Asset {
    Color {
        color: SwatchColor,
    },
    /// The attributes of a [`CharStyle`](photocraft_doc::text::CharStyle).
    CharacterStyle {
        attrs: photocraft_doc::text_styles::StyleAttrs,
    },
    /// The style's own name is empty: the item has it. `patterns`: the item's document has patterns its effects paint with.
    /// `preview`: a small picture (a PNG in base64), so that showing a library opens no document. Empty without one.
    LayerStyle {
        style: StylePreset,
        #[serde(default)]
        patterns: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        preview: String,
    },
    /// The size of its document in pixels, and a picture as a layer style's.
    Graphic {
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        preview: String,
    },
}

/// Counts the changes to library files in this process, and the stores attached.
static CHANGES: AtomicU64 = AtomicU64::new(0);

fn changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

/// Moves whenever this program changes a library, in any session, or a session gets its store: what was read before may be
/// old. Another program's changes do not move it.
pub fn libraries_revision() -> u64 {
    CHANGES.load(Ordering::Relaxed)
}

impl Asset {
    /// Whether the item is nothing without the document beside it.
    fn needs_document(&self) -> bool {
        matches!(self, Self::Graphic { .. } | Self::LayerStyle { patterns: true, .. })
    }
}

/// A library or an item: what the file says beside its content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    format: String,
    version: u32,
    name: String,
    /// Milliseconds since 1970.
    #[serde(default)]
    created: u64,
    #[serde(default)]
    modified: u64,
    /// The library or the item is being deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    deleted: bool,
    /// An item's [`Asset`].
    #[serde(default, skip_serializing_if = "Value::is_null")]
    asset: Value,
    /// Fields this version does not know.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

impl Record {
    fn new(format: &str, name: &str, asset: Value) -> Self {
        let now = now();
        Self { format: format.into(), version: 1, name: name.into(), created: now, modified: now, deleted: false, asset, rest: Map::new() }
    }

    fn decode(bytes: &[u8], format: &str) -> std::result::Result<Self, String> {
        let record: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if record.format != format {
            return Err(format!("unknown format `{}`", record.format));
        }
        if record.version != 1 {
            return Err(format!("unsupported version {}", record.version));
        }
        if record.name.chars().count() > MAX_LIBRARY_NAME {
            return Err(format!("a name longer than {MAX_LIBRARY_NAME} characters"));
        }
        Ok(record)
    }

    fn encode(&self) -> std::result::Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_LIBRARY_RECORD_BYTES {
            return Err(format!("the item takes more than {} MB", MAX_LIBRARY_RECORD_BYTES >> 20));
        }
        Ok(bytes)
    }
}

/// The time in milliseconds, later than at the last call: items made in one go keep their order.
fn now() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let later = |last: u64| now.max(last.saturating_add(1));
    later(LAST.update(Ordering::Relaxed, Ordering::Relaxed, later))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    pub id: String,
    pub name: String,
    /// Milliseconds since 1970, as [`Self::modified`].
    pub created: u64,
    pub modified: u64,
    /// How many item files it has.
    pub items: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryItem {
    pub id: String,
    pub name: String,
    /// Milliseconds since 1970, as [`Self::modified`].
    pub created: u64,
    pub modified: u64,
    /// Bytes its files take.
    pub size: u64,
    pub asset: Asset,
}

/// What could be read, and a message for each file that could not.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing<T> {
    pub found: Vec<T>,
    pub problems: Vec<String>,
}

/// A file under [`LIBRARIES_DIR`]: its library, its item (none for the library's own file) and its extension.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct FileName {
    library: String,
    item: Option<String>,
    extension: &'static str,
}

impl FileName {
    fn library(library: &str) -> Self {
        Self { library: library.into(), item: None, extension: RECORD }
    }

    fn item(library: &str, item: &str, extension: &'static str) -> Self {
        Self { library: library.into(), item: Some(item.into()), extension }
    }

    fn parse(name: &str) -> Option<Self> {
        let leaf = name.strip_prefix(LIBRARIES_DIR)?.strip_prefix('/')?;
        let (stem, extension) = leaf.rsplit_once('.')?;
        let extension = [RECORD, DOCUMENT].into_iter().find(|known| *known == extension)?;
        let (library, item) = stem.split_once('.').map_or((stem, None), |(library, item)| (library, Some(item)));
        let known = is_id(library) && item.is_none_or(is_id) && (item.is_some() || extension == RECORD);
        known.then(|| Self { library: library.into(), item: item.map(str::to_string), extension })
    }
}

impl std::fmt::Display for FileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { library, item, extension } = self;
        match item {
            Some(item) => write!(f, "{LIBRARIES_DIR}/{library}.{item}.{extension}"),
            None => write!(f, "{LIBRARIES_DIR}/{library}.{extension}"),
        }
    }
}

fn is_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn fresh_id() -> String {
    format!("{:08x}{:08x}", crate::filters_ext::fresh_seed(), crate::filters_ext::fresh_seed())
}

/// The largest file of this name, `None` for a name that is no file of a library.
pub fn library_file_limit(name: &str) -> Option<u64> {
    FileName::parse(name).map(|file| if file.extension == DOCUMENT { MAX_LIBRARY_DOCUMENT_BYTES } else { MAX_LIBRARY_RECORD_BYTES })
}

/// The libraries made while the session has no store: in a headless session, and until the store is loaded.
#[derive(Default)]
pub struct UnsavedLibraries(MemBackend);

/// The libraries of a session's store ([`PresetStoreExt::libraries`]).
pub struct Libraries<'a> {
    files: &'a dyn PresetBackend,
    /// Whether they are still there after a restart.
    pub stored: bool,
    waiting: Option<Waiting<'a>>,
}

/// Files made before the store was loaded that it could not take yet. They count as if they were there, and every use of the
/// libraries tries to move them again.
struct Waiting<'a> {
    files: &'a MemBackend,
    why: String,
}

type Outcome<T> = std::result::Result<T, String>;

/// Whether `error` says that `file` is not there, in the words every backend has for it. Any other error, also `os error 24`,
/// says nothing about the file.
fn not_found(file: &FileName, error: &str) -> bool {
    error == format!("{file}: not found")
}

impl Libraries<'_> {
    fn names(&self) -> Outcome<BTreeMap<FileName, u64>> {
        let mut files = self.files.list_libraries()?;
        if let Some(waiting) = &self.waiting {
            files.extend(waiting.files.list_libraries()?);
        }
        Ok(files.into_iter().filter_map(|(name, size)| Some((FileName::parse(&name)?, size))).collect())
    }

    /// Whether the file is stored, but was not read into this session (it is listed empty). Its name is no longer free to be
    /// taken for a missing or empty one, and it must not be removed.
    fn not_loaded(&self, file: &FileName) -> bool {
        self.files.not_loaded(&file.to_string())
    }

    fn read(&self, file: &FileName) -> Outcome<Vec<u8>> {
        let max = if file.extension == DOCUMENT { MAX_LIBRARY_DOCUMENT_BYTES } else { MAX_LIBRARY_RECORD_BYTES };
        match (self.files.read(&file.to_string(), max), &self.waiting) {
            (Err(e), Some(waiting)) if not_found(file, &e) => waiting.files.read(&file.to_string(), max),
            (read, _) => read,
        }
    }

    fn write(&self, file: &FileName, bytes: &[u8]) -> Outcome<()> {
        self.files.write(&file.to_string(), bytes)?;
        // Not after a failure: what waits for a full disk is tried again at every use, and nothing is new then.
        changed();
        // An older copy that waits must not come after it.
        self.waiting.as_ref().map_or(Ok(()), |waiting| waiting.files.remove(&file.to_string()))
    }

    fn remove(&self, file: &FileName) -> Outcome<()> {
        self.files.remove(&file.to_string())?;
        // Last, as it may be the only copy.
        if let Some(waiting) = &self.waiting {
            waiting.files.remove(&file.to_string())?;
        }
        changed();
        Ok(())
    }

    /// Whether the library was deleted, or is being deleted; an error when its file cannot tell.
    fn deleted(&self, library: &str) -> Outcome<bool> {
        let file = FileName::library(library);
        match self.read(&file) {
            Ok(bytes) => Record::decode(&bytes, LIBRARY_FORMAT).map(|record| record.deleted),
            Err(e) if not_found(&file, &e) => Ok(true),
            Err(e) => Err(e),
        }
    }

    /// The library's record; an error for one that is gone or being deleted.
    fn library(&self, id: &str) -> Outcome<Record> {
        let gone = || format!("there is no library `{id}`");
        if !is_id(id) {
            return Err(gone());
        }
        let file = FileName::library(id);
        let bytes = self.read(&file).map_err(|e| if not_found(&file, &e) { gone() } else { e })?;
        let record = Record::decode(&bytes, LIBRARY_FORMAT).map_err(|e| format!("{file}: {e}"))?;
        if record.deleted { Err(gone()) } else { Ok(record) }
    }

    fn item(&self, library: &str, id: &str) -> Outcome<Record> {
        self.library(library)?;
        let gone = || format!("there is no item `{id}` in this library");
        if !is_id(id) {
            return Err(gone());
        }
        let file = FileName::item(library, id, RECORD);
        let bytes = self.read(&file).map_err(|e| if not_found(&file, &e) { gone() } else { e })?;
        let record = Record::decode(&bytes, ITEM_FORMAT).map_err(|e| format!("{file}: {e}"))?;
        if record.deleted { Err(gone()) } else { Ok(record) }
    }

    /// Every library, by name.
    pub fn list(&self) -> Outcome<Listing<Library>> {
        let files = self.names()?;
        let mut items: BTreeMap<&str, usize> = BTreeMap::new();
        for file in files.keys().filter(|file| file.item.is_some() && file.extension == RECORD) {
            *items.entry(&file.library).or_default() += 1;
        }
        let mut listing = Listing { found: Vec::new(), problems: self.waiting.iter().map(|waiting| waiting.why.clone()).collect() };
        for file in files.keys().filter(|file| file.item.is_none()) {
            let items = items.remove(file.library.as_str()).unwrap_or_default();
            if self.not_loaded(file) {
                listing.problems.push(format!("Libraries: {file} skipped: it {NOT_LOADED}"));
                continue;
            }
            match self.read(file).and_then(|bytes| Record::decode(&bytes, LIBRARY_FORMAT)) {
                Ok(Record { deleted: true, .. }) => {}
                Ok(Record { name, created, modified, .. }) => listing.found.push(Library { id: file.library.clone(), name, created, modified, items }),
                Err(e) => listing.problems.push(format!("Libraries: {file} skipped: {e}")),
            }
        }
        // Items whose library file is missing: whatever it was called, they are still on the disk.
        listing
            .problems
            .extend(items.iter().map(|(id, n)| format!("Libraries: {} is missing; items of that library left on the disk: {n}", FileName::library(id))));
        listing.found.sort_by_cached_key(|l| (l.name.to_lowercase(), l.id.clone()));
        Ok(listing)
    }

    /// The items of a library, in the order they were added.
    pub fn items(&self, library: &str) -> Outcome<Listing<LibraryItem>> {
        self.library(library)?;
        let files = self.names()?;
        let mut listing = Listing { found: Vec::new(), problems: self.waiting.iter().map(|waiting| waiting.why.clone()).collect() };
        for (file, size) in files.iter().filter(|(file, _)| file.library == library && file.extension == RECORD) {
            let Some(id) = &file.item else { continue };
            let document = files.get(&FileName::item(library, id, DOCUMENT)).filter(|size| **size > 0);
            if self.not_loaded(file) {
                listing.problems.push(format!("Libraries: {file} skipped: it {NOT_LOADED}"));
                continue;
            }
            let record = self.read(file).and_then(|bytes| Record::decode(&bytes, ITEM_FORMAT));
            if record.as_ref().is_ok_and(|record| record.deleted) {
                self.finish_removing(library, id).ok();
                continue;
            }
            match record.and_then(|r| Ok((asset(&r)?, r))) {
                Ok((asset, _)) if asset.needs_document() && document.is_none() => {
                    let layers = FileName::item(library, id, DOCUMENT);
                    let why = if self.not_loaded(&layers) { format!("{layers} {NOT_LOADED}") } else { format!("{layers} is missing or empty") };
                    listing.problems.push(format!("Libraries: {file} skipped: {why}"));
                }
                Ok((asset, Record { name, created, modified, .. })) => {
                    let size = size + document.copied().unwrap_or_default();
                    listing.found.push(LibraryItem { id: id.clone(), name, created, modified, size, asset });
                }
                Err(e) => listing.problems.push(format!("Libraries: {file} skipped: {e}")),
            }
        }
        // The program that added it ended between its two files.
        let alone = |file: &&FileName| file.item.as_ref().is_some_and(|id| !files.contains_key(&FileName::item(library, id, RECORD)));
        for file in files.keys().filter(|file| file.library == library && file.extension == DOCUMENT).filter(alone) {
            listing.problems.push(format!("Libraries: {file} skipped: what it belongs to is missing"));
        }
        listing.found.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        Ok(listing)
    }

    /// Makes an empty library and returns its id. Another library may have the same name.
    pub fn create(&self, name: &str) -> Outcome<String> {
        if self.names()?.keys().filter(|file| file.item.is_none()).count() >= MAX_LIBRARIES {
            return Err(format!("there are {MAX_LIBRARIES} libraries already, the most there can be"));
        }
        let id = fresh_id();
        let file = FileName::library(&id);
        let written = self.write(&file, &Record::new(LIBRARY_FORMAT, name, Value::Null).encode()?);
        if written.is_err() {
            // Nobody asks for this id again, so the browser's store must not go on waiting to save it.
            self.remove(&file).ok();
        }
        written.map(|()| id)
    }

    pub fn rename(&self, library: &str, name: &str) -> Outcome<()> {
        let record = Record { name: name.into(), modified: now(), ..self.library(library)? };
        self.write(&FileName::library(library), &record.encode()?)
    }

    /// Deletes a library with all its items.
    pub fn delete(&self, library: &str) -> Outcome<()> {
        let record = Record { deleted: true, ..self.library(library)? };
        self.write(&FileName::library(library), &record.encode()?)?;
        // It is gone from every list now. What cannot be removed yet goes at the next start.
        self.finish_deleting(library).ok();
        Ok(())
    }

    fn finish_deleting(&self, library: &str) -> Outcome<()> {
        // Each item's record goes before its document, so none is left without its layers.
        for file in self.names()?.keys().filter(|file| file.library == library && file.item.is_some()) {
            self.remove(file)?;
        }
        self.remove(&FileName::library(library))
    }

    /// Adds an item and returns its id. `document` is what a graphic, or a layer style with patterns, keeps beside it.
    pub fn add(&self, library: &str, name: &str, asset: &Asset, document: Option<&[u8]>) -> Outcome<String> {
        let asset = serde_json::to_value(asset).map_err(|e| e.to_string())?;
        self.put(library, &Record::new(ITEM_FORMAT, name, asset), document)
    }

    fn put(&self, library: &str, record: &Record, document: Option<&[u8]>) -> Outcome<String> {
        self.library(library)?;
        let bytes = record.encode()?;
        // Reading it back would fail, so it is not written.
        if asset(&Record::decode(&bytes, ITEM_FORMAT)?)?.needs_document() && document.is_none() {
            return Err("the document of the item is missing".into());
        }
        let files = self.names()?;
        if files.keys().filter(|file| file.library == library && file.item.is_some() && file.extension == RECORD).count() >= MAX_LIBRARY_ITEMS {
            return Err(format!("the library has {MAX_LIBRARY_ITEMS} items already, the most it can hold"));
        }
        let new = bytes.len() as u64 + document.map_or(0, |d| d.len() as u64);
        if document.is_some_and(|d| d.len() as u64 > MAX_LIBRARY_DOCUMENT_BYTES) {
            return Err(format!("the item takes more than {} MB", MAX_LIBRARY_DOCUMENT_BYTES >> 20));
        }
        if files.values().sum::<u64>().saturating_add(new) > MAX_LIBRARIES_BYTES {
            return Err(format!("the libraries take {} GB already, the most they can", MAX_LIBRARIES_BYTES >> 30));
        }
        let id = fresh_id();
        let (record, layers) = (FileName::item(library, &id, RECORD), FileName::item(library, &id, DOCUMENT));
        let written = document.map_or(Ok(()), |d| self.write(&layers, d)).and_then(|()| self.write_item(&record, &bytes));
        if written.is_err() {
            // As in `create`.
            self.remove(&record).ok();
            self.remove(&layers).ok();
        }
        written.map(|()| id)
    }

    /// Writes a file of an item. Another program may have deleted the library since it was read: it removed the files it saw,
    /// and this one goes too. When that cannot be told, it is written all the same.
    fn write_item(&self, file: &FileName, bytes: &[u8]) -> Outcome<()> {
        self.write(file, bytes)?;
        if self.deleted(&file.library).unwrap_or(false) {
            self.remove(file).ok();
            return Err(format!("there is no library `{}`", file.library));
        }
        Ok(())
    }

    pub fn rename_item(&self, library: &str, item: &str, name: &str) -> Outcome<()> {
        let record = Record { name: name.into(), modified: now(), ..self.item(library, item)? };
        self.write_item(&FileName::item(library, item, RECORD), &record.encode()?)
    }

    /// Puts `asset` in the place of what an item is, under `name`. For another asset of the same type, and one without a document.
    pub fn change_item(&self, library: &str, item: &str, name: &str, asset: &Asset) -> Outcome<()> {
        let asset = serde_json::to_value(asset).map_err(|e| e.to_string())?;
        let mut record = Record { name: name.into(), modified: now(), ..self.item(library, item)? };
        // Key by key, for those this version does not know.
        match (&mut record.asset, asset) {
            (Value::Object(old), Value::Object(new)) => old.extend(new),
            (old, new) => *old = new,
        }
        self.write_item(&FileName::item(library, item, RECORD), &record.encode()?)
    }

    /// A copy with the same name, as a new item. Returns its id.
    pub fn duplicate_item(&self, library: &str, item: &str) -> Outcome<String> {
        let now = now();
        let record = Record { created: now, modified: now, ..self.item(library, item)? };
        let document = self.document(library, item)?;
        self.put(library, &record, document.as_deref())
    }

    pub fn remove_item(&self, library: &str, item: &str) -> Outcome<()> {
        self.library(library)?;
        let (record, document) = (FileName::item(library, item, RECORD), FileName::item(library, item, DOCUMENT));
        // One that cannot be read can be removed as well, and so can a document that an earlier removal left.
        let files = self.names()?;
        if !is_id(item) || !(files.contains_key(&record) || files.contains_key(&document)) {
            return Err(format!("there is no item `{item}` in this library"));
        }
        // A file that is only listed empty is stored: removing it would delete what a reload shows.
        if self.not_loaded(&record) || self.not_loaded(&document) {
            return Err(format!("the item `{item}` is stored but was not loaded this time; reload to use or remove it"));
        }
        // With two files to remove it is marked first, and then it is gone from the library whatever happens to them. A disk without
        // room for the mark removes them all the same.
        let mark = || self.write(&record, &Record { deleted: true, asset: Value::Null, ..self.item(library, item)? }.encode()?);
        let marked = files.contains_key(&document) && mark().is_ok();
        let removed = self.finish_removing(library, item);
        if marked { Ok(()) } else { removed }
    }

    /// The document first: while it cannot be removed, the item is whole, or marked.
    fn finish_removing(&self, library: &str, item: &str) -> Outcome<()> {
        self.remove(&FileName::item(library, item, DOCUMENT))?;
        self.remove(&FileName::item(library, item, RECORD))
    }

    /// What an item is.
    pub fn asset(&self, library: &str, item: &str) -> Outcome<Asset> {
        asset(&self.item(library, item)?)
    }

    /// The document an item keeps beside it, if it has one. An empty file is none: in the web app it stands for one that could
    /// not be loaded.
    pub fn document(&self, library: &str, item: &str) -> Outcome<Option<Vec<u8>>> {
        self.item(library, item)?;
        let file = FileName::item(library, item, DOCUMENT);
        let names = self.names()?;
        if names.get(&file).is_some_and(|size| *size > 0) {
            self.read(&file).map(Some)
        } else if self.not_loaded(&file) {
            Err(format!("the document of the item {NOT_LOADED}"))
        } else {
            Ok(None)
        }
    }
}

fn asset(record: &Record) -> Outcome<Asset> {
    from_value(&record.asset)
}

fn from_value<T: DeserializeOwned>(value: &Value) -> Outcome<T> {
    serde_json::from_value(value.clone()).map_err(|e| e.to_string())
}

/// Finishes what an earlier run began to delete, and returns a message for each library that cannot be read.
pub(super) fn check(files: &dyn PresetBackend) -> Vec<String> {
    let libraries = Libraries { files, stored: true, waiting: None };
    let names = match libraries.names() {
        Ok(names) => names,
        Err(e) => return vec![format!("Libraries: {e}")],
    };
    for file in names.keys().filter(|file| file.item.is_none()) {
        if libraries.read(file).and_then(|bytes| Record::decode(&bytes, LIBRARY_FORMAT)).is_ok_and(|record| record.deleted) {
            libraries.finish_deleting(&file.library).ok();
        }
    }
    libraries.list().map(|listing| listing.problems).unwrap_or_default()
}

/// Libraries made before the store was loaded move into it. The warning returned says why some did not yet.
pub(super) fn write_kept_in_memory(s: &Session) -> Option<String> {
    changed();
    of(s).ok()?.waiting.map(|waiting| waiting.why)
}

/// Moves the files of `kept` into `store`. A file leaves the memory only once it is written, and the next try goes on from
/// there. One that fails holds up its own item or library alone; the first failure is the error.
fn move_kept(kept: &MemBackend, store: &dyn PresetBackend) -> Outcome<()> {
    let files: [&dyn PresetBackend; 2] = [kept, store];
    let [kept, store] = files.map(|files| Libraries { files, stored: true, waiting: None });
    let mut names: Vec<FileName> = kept.names()?.into_keys().collect();
    // The library, then the documents, then the items that need them.
    names.sort_by_key(|file| (file.item.is_some(), file.extension == RECORD));
    let (mut failed, mut first_error) = (BTreeSet::new(), None);
    for file in &names {
        let (library, item) = (file.library.as_str(), file.item.as_deref());
        if failed.contains(&(library, None)) || failed.contains(&(library, item)) {
            continue;
        }
        let moved = (|| {
            // The library is in the store by now, unless another program has deleted it there. While that cannot be told, the
            // file waits.
            if file.item.is_none() {
                store.write(file, &kept.read(file)?)?;
            } else if !store.deleted(&file.library)? {
                // `write_item` takes the file back when the library was deleted after the check above. Then there is nothing
                // to move, and the file must not wait for the next try. Only a library that is gone counts: any other error,
                // also one of reading its file, keeps the file.
                if let Err(e) = store.write_item(file, &kept.read(file)?)
                    && !store.deleted(&file.library)?
                {
                    return Err(e);
                }
            }
            kept.remove(file)
        })();
        if let Err(e) = moved {
            failed.insert((library, item));
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// The session's libraries, behind [`PresetStoreExt::libraries`].
pub(super) fn of(s: &Session) -> Result<Libraries<'_>> {
    let kept = &s.slot::<UnsavedLibraries>()?.0;
    let Some(store) = s.preset_store() else { return Ok(Libraries { files: kept, stored: false, waiting: None }) };
    let store = store.backend.as_ref();
    let waiting = move_kept(kept, store)
        .err()
        .map(|e| Waiting { files: kept, why: format!("Libraries made before the preset store was loaded are not all saved yet: {e}") });
    Ok(Libraries { files: store, stored: true, waiting })
}
