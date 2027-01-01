//! #7532: Type › Resolve Missing Fonts… with `download` installs the document's missing families
//! that the font store's index lists, only while the user has font downloads on, and never one
//! the document doesn't miss or the index doesn't list. A stand-in store (craft-font-manager's
//! `FakeStore`) takes the place of the network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use craft_font_manager::index::Index;
use craft_font_manager::store::{Call, FakeStore, Installer};
use serde_json::{Value, json};

use crate::Session;

/// Missing families the store's index lists.
const LISTED: &str = "No Such Font Family";
const ALSO_LISTED: &str = "Another Listed Family";
/// A missing family the index doesn't list.
const UNLISTED: &str = "Nowhere To Be Found Family";
/// An installed family, which the index lists too.
const INSTALLED: &str = "JetBrains Mono";

const COMMIT: &str = "45e3d5269e4a17d823f6d84470bc084dc5ae46f6";

/// The index path of `family`'s one file.
fn file_path(family: &str) -> String {
    let slug: String = family.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("ofl/{}/{slug}-Regular.ttf", slug.to_lowercase())
}

/// A Google Fonts index (format 1.0) of `families`, one file each.
fn index_of(families: &[&str]) -> Index {
    let entries: Vec<Value> = families
        .iter()
        .map(|family| {
            let slug: String = family.chars().filter(char::is_ascii_alphanumeric).collect();
            json!({"family": family, "license": "OFL", "license_path": null, "files": [{
                "path": file_path(family), "size": 4, "sha256": "0".repeat(64), "style": "normal", "weight": 400,
                "axes": [], "postscript": [format!("{slug}-Regular")]
            }]})
        })
        .collect();
    let index = json!({
        "schema": 1, "version": "1.0", "source": "google/fonts", "commit": COMMIT,
        "base_url": format!("https://cdn.jsdelivr.net/gh/google/fonts@{COMMIT}/"),
        "fallback_base_url": format!("https://raw.githubusercontent.com/google/fonts/{COMMIT}/"),
        "languages": [], "scripts": [],
        "families": entries,
    });
    Index::from_bytes(index.to_string().as_bytes()).expect("a valid index")
}

/// A stand-in store whose index lists `LISTED`, `ALSO_LISTED` and `INSTALLED`, with downloads on
/// or off, installing into a fresh folder.
fn store(name: &str, downloads: bool) -> (Arc<FakeStore>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("photocraft-7532-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let families = [LISTED, ALSO_LISTED, INSTALLED];
    let files: HashMap<String, Vec<u8>> = families.iter().map(|f| (file_path(f), b"font".to_vec())).collect();
    let store = FakeStore::new(&dir, files).with_index(index_of(&families));
    store.allow_downloads(downloads).expect("the stand-in takes the setting");
    (Arc::new(store), dir)
}

/// A document with one type layer in each of `fonts`, using `store`.
fn session_with(fonts: &[&str], store: &Arc<FakeStore>) -> Session {
    let mut s = crate::session();
    s.font_store = Some(Arc::clone(store) as Arc<dyn Installer>);
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    for (i, font) in fonts.iter().enumerate() {
        let y = 40 + 50 * i32::try_from(i).unwrap();
        s.execute("type.create", json!({"x": 20, "y": y, "text": "Ab", "size": 24})).unwrap();
        s.execute("type.setStyle", json!({"font": font})).unwrap();
    }
    s
}

fn installs(store: &FakeStore) -> Vec<String> {
    store
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Install(family) => Some(family),
            _ => None,
        })
        .collect()
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn download_installs_the_missing_families_the_store_lists_and_nothing_else() {
    let _installs = catalog_installs();
    let (store, dir) = store("listed", true);
    let mut s = session_with(&[LISTED, UNLISTED, INSTALLED], &store);
    let missing = s.execute("type.resolveMissingFonts", json!({})).unwrap()["missing"].clone();
    let missing: Vec<&str> = missing.as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(missing.len() == 2 && missing.contains(&LISTED) && missing.contains(&UNLISTED), "the document misses these two: {missing:?}");
    let states = history_len(&s);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap();

    assert_eq!(installs(&store), [LISTED], "only the missing family the index lists is downloaded");
    assert_eq!(out["installed"], json!([LISTED]));
    assert_eq!(out["unavailable"], json!([UNLISTED]), "the reply names the family the store can't supply");
    assert_eq!(out["failed"], json!([]));
    assert!(dir.join(LISTED).is_dir(), "the store installed the family's files");
    assert_eq!(history_len(&s), states, "installing fonts is no History step");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_never_turns_font_downloads_on() {
    let (store, dir) = store("off", false);
    let mut s = session_with(&[LISTED], &store);

    let err = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap_err().to_string();

    assert!(err.contains("turned off"), "{err}");
    assert!(installs(&store).is_empty(), "nothing is downloaded while the user has downloads off");
    assert!(!store.downloads_allowed(), "the command left the user's setting alone");
    assert!(!dir.join(LISTED).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn families_limits_the_download_to_the_ones_named() {
    let _installs = catalog_installs();
    let (store, dir) = store("families", true);
    let mut s = session_with(&[LISTED, ALSO_LISTED], &store);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true, "families": [ALSO_LISTED, INSTALLED]})).unwrap();

    // INSTALLED is named but not missing: it is never downloaded.
    assert_eq!(installs(&store), [ALSO_LISTED]);
    assert_eq!(out["installed"], json!([ALSO_LISTED]));
    assert_eq!(out["ignored"], json!([INSTALLED]), "the reply names the family that was asked for but is not missing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn families_match_the_missing_ones_ignoring_case() {
    let _installs = catalog_installs();
    let (store, dir) = store("case", true);
    let mut s = session_with(&[LISTED], &store);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true, "families": [LISTED.to_uppercase(), "No Such Family At All"]})).unwrap();

    assert_eq!(installs(&store), [LISTED]);
    assert_eq!(out["installed"], json!([LISTED]), "named as the document has it");
    assert_eq!(out["ignored"], json!(["No Such Family At All"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_request_that_matches_nothing_says_so() {
    let (store, dir) = store("ignored", true);
    let mut s = session_with(&[LISTED], &store);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true, "families": [INSTALLED]})).unwrap();

    assert!(installs(&store).is_empty());
    assert_eq!(out["ignored"], json!([INSTALLED]));
    assert_eq!(out["installed"], json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn null_map_and_families_are_the_same_as_leaving_them_out() {
    let _installs = catalog_installs();
    let (store, dir) = store("null", true);
    let mut s = session_with(&[LISTED], &store);

    let query = s.execute("type.resolveMissingFonts", json!({"map": null, "families": null})).unwrap();
    assert_eq!(query["missing"], json!([LISTED]));
    let out = s.execute("type.resolveMissingFonts", json!({"download": true, "map": null})).unwrap();

    assert_eq!(out["installed"], json!([LISTED]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn families_without_download_is_an_error() {
    let (store, dir) = store("families-only", true);
    let mut s = session_with(&[LISTED], &store);

    assert!(s.execute("type.resolveMissingFonts", json!({"families": [LISTED]})).is_err());
    assert!(store.calls().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn downloads_off_is_said_when_only_unlisted_families_are_missing() {
    let (store, dir) = store("off-unlisted", false);
    let mut s = session_with(&[UNLISTED], &store);

    let err = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap_err().to_string();

    assert!(err.contains("turned off"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_index_that_could_not_be_loaded_is_named_in_the_reply() {
    let (store, dir) = store("problems", true);
    store.add_user_source("https://example.com/fonts/index.json").unwrap();
    let mut s = session_with(&[UNLISTED], &store);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap();

    assert_eq!(out["unavailable"], json!([UNLISTED]));
    let problems = out["sourceProblems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0]["source"].as_str().unwrap().contains("example.com"), "{problems:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A family the stand-in store installs, that the installed-font catalog also gains (what the
/// suite's store does by rescanning it), so the command's registration and redraw run.
const FRESH: &str = "Zetbrains Down";

/// Held for the whole of each test whose download succeeds, whichever store it installs through.
/// The installed-font catalog and the shared text engine are the process's, and every successful
/// download registers what the catalog gained (once per catalog change): with plain `cargo test`,
/// one test's registration would otherwise take the fonts another just installed through
/// [`CatalogStore`], and that one's layer is not redrawn.
static CATALOG_INSTALLS: Mutex<()> = Mutex::new(());

/// Takes [`CATALOG_INSTALLS`] (a test that failed while holding it leaves it usable).
fn catalog_installs() -> std::sync::MutexGuard<'static, ()> {
    CATALOG_INSTALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`FakeStore`] whose installs also add the files to the installed-font catalog.
struct CatalogStore {
    inner: Arc<FakeStore>,
    dir: std::path::PathBuf,
}

impl craft_font_manager::store::PreviewStore for CatalogStore {}

impl Installer for CatalogStore {
    fn downloads_allowed(&self) -> bool {
        self.inner.downloads_allowed()
    }

    fn allow_downloads(&self, allowed: bool) -> Result<(), craft_font_manager::store::StoreError> {
        self.inner.allow_downloads(allowed)
    }

    fn install(
        &self,
        index: &Index,
        family: &craft_font_manager::index::Family,
        progress: &mut dyn FnMut(craft_font_manager::store::Progress),
    ) -> Result<(), craft_font_manager::store::StoreError> {
        self.inner.install(index, family, progress)?;
        let folder = self.dir.join(&family.family);
        for entry in std::fs::read_dir(folder).map_err(|e| craft_font_manager::store::StoreError::new(e.to_string()))? {
            let path = entry.map_err(|e| craft_font_manager::store::StoreError::new(e.to_string()))?.path();
            let _ = photocraft_text::fonts::installed_catalog().add_file(
                &path,
                craft_font_manager::craft_font_catalog::Source::Store,
                &craft_font_manager::craft_font_catalog::Limits::default(),
            );
        }
        Ok(())
    }

    fn install_file(
        &self,
        index: &Index,
        family: &craft_font_manager::index::Family,
        path: &str,
        progress: &mut dyn FnMut(craft_font_manager::store::Progress),
    ) -> Result<(), craft_font_manager::store::StoreError> {
        self.inner.install_file(index, family, path, progress)
    }

    fn remove(&self, request: &craft_font_manager::store::RemoveRequest) -> Result<(), craft_font_manager::store::StoreError> {
        self.inner.remove(request)
    }

    fn download(
        &self,
        index: &Index,
        family: &craft_font_manager::index::Family,
        progress: &mut dyn FnMut(craft_font_manager::store::Progress),
    ) -> Result<Vec<craft_font_manager::store::Downloaded>, craft_font_manager::store::StoreError> {
        self.inner.download(index, family, progress)
    }

    fn indexes(&self) -> Result<Index, craft_font_manager::store::StoreError> {
        self.inner.indexes()
    }
}

/// JetBrains Mono renamed to `family` in its name table (ASCII and UTF-16BE records; `family` has the same length).
fn renamed_font(family: &str) -> Vec<u8> {
    let mut bytes = photocraft_text::fonts::JETBRAINS_MONO_REGULAR.clone();
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    for (from, to) in [(b"JetBrains Mono".to_vec(), family.as_bytes().to_vec()), (utf16("JetBrains Mono"), utf16(family))] {
        let mut i = 0;
        while let Some(at) = bytes[i..].windows(from.len()).position(|w| w == from) {
            bytes[i + at..i + at + to.len()].copy_from_slice(&to);
            i += at + to.len();
        }
    }
    bytes
}

fn layer_bounds(s: &Session) -> [i32; 4] {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Text(t) = &layer.content else { panic!("a type layer") };
    let b = t.cache.as_ref().expect("the layer has pixels").content_bounds();
    [b.x0, b.y0, b.x1, b.y1]
}

#[test]
fn an_installed_family_is_registered_and_its_type_layers_are_redrawn() {
    let _installs = catalog_installs();
    let dir = std::env::temp_dir().join(format!("photocraft-7532-{}-registered", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: HashMap<String, Vec<u8>> = [(file_path(FRESH), renamed_font(FRESH))].into();
    let fake = FakeStore::new(&dir, files).with_index(index_of(&[FRESH]));
    fake.allow_downloads(true).expect("the stand-in takes the setting");
    let store = Arc::new(CatalogStore { inner: Arc::new(fake), dir: dir.clone() });
    // The shared engine reads the installed fonts (it does not in tests until asked).
    photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).fonts.load_system_fonts();
    let mut s = crate::session();
    s.font_store = Some(Arc::clone(&store) as Arc<dyn Installer>);
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    s.execute("type.create", json!({"x": 20, "y": 40, "text": "Ab", "size": 24})).unwrap();
    s.execute("type.setStyle", json!({"font": FRESH})).unwrap();
    let before = layer_bounds(&s);
    let states = history_len(&s);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap();

    assert_eq!(out["installed"], json!([FRESH]));
    assert_eq!(out["missing"], json!([]), "the installed family is no longer missing");
    assert_ne!(layer_bounds(&s), before, "the layer is drawn with the new font, not the fallback");
    assert_eq!(history_len(&s), states, "no History step");
    assert!(s.stale_type_layers.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_missing_asks_the_store_nothing() {
    let (store, dir) = store("nothing", true);
    let mut s = session_with(&[INSTALLED], &store);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap();

    assert!(store.calls().is_empty(), "{:?}", store.calls());
    assert_eq!((&out["missing"], &out["installed"]), (&json!([]), &json!([])));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_download_is_an_error_not_a_success() {
    let (store, dir) = store("failed", true);
    let mut s = session_with(&[LISTED], &store);
    store.fail_next("the network is down");

    let err = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap_err().to_string();

    assert!(err.contains("the network is down"), "{err}");
    assert!(!dir.join(LISTED).exists(), "nothing was installed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn map_and_download_are_not_combined() {
    let (store, dir) = store("both", true);
    let mut s = session_with(&[LISTED], &store);

    let both = s.execute("type.resolveMissingFonts", json!({"download": true, "map": {LISTED: INSTALLED}}));

    assert!(both.is_err());
    assert!(store.calls().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #26999: a missing face is reported by family and face, and the store lists it by its family.
#[test]
fn a_missing_face_of_an_installed_family_is_installed_with_its_family() {
    const FAMILY: &str = "Store Gap Probe";
    let _installs = catalog_installs();
    let face = |source: &[u8], ps: &str| super::tests::renamed_face(source, FAMILY, ps);
    let dir = std::env::temp_dir().join(format!("photocraft-26999-{}-face", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: HashMap<String, Vec<u8>> = [(file_path(FAMILY), face(&photocraft_text::fonts::JETBRAINS_MONO_REGULAR, "StoreGapProbe-Black"))].into();
    let fake = FakeStore::new(&dir, files).with_index(index_of(&[FAMILY]));
    fake.allow_downloads(true).expect("the stand-in takes the setting");
    let store = Arc::new(CatalogStore { inner: Arc::new(fake), dir: dir.clone() });
    {
        let mut engine = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        engine.fonts.load_system_fonts();
        engine.register_font_data(face(&photocraft_text::fonts::INTER_REGULAR, "StoreGapProbe-Regular"));
    }
    let mut s = crate::session();
    s.font_store = Some(Arc::clone(&store) as Arc<dyn Installer>);
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let black = json!({"x": 20, "y": 40, "text": "Ab", "size": 24, "font": FAMILY, "weight": 900, "postscriptName": "StoreGapProbe-Black"});
    s.execute("type.create", black).unwrap();
    assert_eq!(s.execute("type.resolveMissingFonts", json!({})).unwrap()["missing"], json!(["Store Gap Probe Black"]));
    let before = layer_bounds(&s);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap();

    assert_eq!(installs(&store.inner), [FAMILY]);
    assert_eq!((&out["installed"], &out["unavailable"]), (&json!([FAMILY]), &json!([])));
    assert_eq!(out["missing"], json!([]), "the face is no longer missing");
    assert_ne!(layer_bounds(&s), before, "the layer is drawn in the installed face");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn families_names_a_missing_face_by_its_family_or_as_it_is_listed() {
    // A family of its own, so no font installed on the machine has the faces.
    const FAMILY: &str = "Listed Gap Probe";
    const BLACK: &str = "Listed Gap Probe Black";
    let _installs = catalog_installs();
    let dir = std::env::temp_dir().join(format!("photocraft-26999-{}-families", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: HashMap<String, Vec<u8>> = [LISTED, FAMILY].iter().map(|f| (file_path(f), b"font".to_vec())).collect();
    let store = FakeStore::new(&dir, files).with_index(index_of(&[LISTED, FAMILY]));
    store.allow_downloads(true).expect("the stand-in takes the setting");
    let store = Arc::new(store);
    let regular = super::tests::renamed_face(&photocraft_text::fonts::INTER_REGULAR, FAMILY, "ListedGapProbe-Regular");
    photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).register_font_data(regular);
    let mut s = session_with(&[LISTED], &store);
    for (y, ps, italic) in [(100, "ListedGapProbe-Black", false), (150, "ListedGapProbe-BlackItalic", true)] {
        let face = json!({"x": 20, "y": y, "text": "Ab", "size": 24, "font": FAMILY, "weight": 900, "italic": italic, "postscriptName": ps});
        s.execute("type.create", face).unwrap();
    }
    let missing = s.execute("type.resolveMissingFonts", json!({})).unwrap()["missing"].clone();
    assert!(missing.as_array().unwrap().len() == 3 && missing.as_array().unwrap().contains(&json!(BLACK)), "{missing}");

    for name in [FAMILY, BLACK] {
        let earlier = installs(&store).len();
        let out = s.execute("type.resolveMissingFonts", json!({"download": true, "families": [name]})).unwrap();
        assert_eq!(installs(&store)[earlier..], [FAMILY], "{name}: the family is installed once and nothing else is");
        assert_eq!((&out["installed"], &out["ignored"]), (&json!([FAMILY]), &json!([])), "{name}");
        // The stand-in's files are no fonts, so the faces stay missing, as the reports named them.
        assert_eq!(out["missing"], missing, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_faces_of_one_family_spelled_in_different_case_install_it_once() {
    const FAMILY: &str = "Cased Gap Probe";
    let _installs = catalog_installs();
    let dir = std::env::temp_dir().join(format!("photocraft-26999-{}-cased", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = FakeStore::new(&dir, [(file_path(FAMILY), b"font".to_vec())].into()).with_index(index_of(&[FAMILY]));
    store.allow_downloads(true).expect("the stand-in takes the setting");
    let store = Arc::new(store);
    let regular = super::tests::renamed_face(&photocraft_text::fonts::INTER_REGULAR, FAMILY, "CasedGapProbe-Regular");
    photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).register_font_data(regular);
    let mut s = session_with(&[], &store);
    for (y, family, ps, italic) in [(50, FAMILY, "CasedGapProbe-Black", false), (100, "cased gap probe", "CasedGapProbe-BlackItalic", true)] {
        let face = json!({"x": 20, "y": y, "text": "Ab", "size": 24, "font": family, "weight": 900, "italic": italic, "postscriptName": ps});
        s.execute("type.create", face).unwrap();
    }
    let missing = s.execute("type.resolveMissingFonts", json!({})).unwrap()["missing"].clone();
    assert!(missing.as_array().unwrap().len() == 2 && missing.to_string().contains("cased gap probe Black"), "two missing faces: {missing}");

    let out = s.execute("type.resolveMissingFonts", json!({"download": true})).unwrap();

    assert_eq!(installs(&store).len(), 1, "{:?}", store.calls());
    let installed = out["installed"].as_array().unwrap();
    assert!(installed.len() == 1 && installed[0].as_str().unwrap().eq_ignore_ascii_case(FAMILY), "the family is reported once: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}
