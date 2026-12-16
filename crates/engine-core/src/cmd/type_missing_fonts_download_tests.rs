//! #7532: Type › Resolve Missing Fonts… with `download` installs the document's missing families
//! that the font store's index lists, only while the user has font downloads on, and never one
//! the document doesn't miss or the index doesn't list. A stand-in store (craft-font-manager's
//! `FakeStore`) takes the place of the network.

use std::collections::HashMap;
use std::sync::Arc;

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
    let (store, dir) = store("families", true);
    let mut s = session_with(&[LISTED, ALSO_LISTED], &store);

    let out = s.execute("type.resolveMissingFonts", json!({"download": true, "families": [ALSO_LISTED, INSTALLED]})).unwrap();

    // INSTALLED is named but not missing: it is never downloaded.
    assert_eq!(installs(&store), [ALSO_LISTED]);
    assert_eq!(out["installed"], json!([ALSO_LISTED]));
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
