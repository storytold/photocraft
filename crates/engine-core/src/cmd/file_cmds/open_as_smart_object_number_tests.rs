//! File › Open as Smart Object numbers a new document after the highest open one (#28389).

use super::*;

fn write_png(name: &str) -> String {
    // A folder of its own for each file: the tests run at the same time and write the same name.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("photocraft-open-as-so-number-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgb, vec![90; 48]).unwrap();
    let path = dir.join(name).to_string_lossy().into_owned();
    std::fs::write(&path, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    path
}

/// A session with an untitled document open under each of `names`.
fn with_open(names: &[&str]) -> Session {
    let mut s = crate::session();
    for name in names {
        s.execute("file.new", json!({"width": 4, "height": 4, "name": name})).unwrap();
    }
    s
}

/// The name `path` opens under, which the reply and the open document must agree on.
fn opened(s: &mut Session, path: &str) -> String {
    let reply = s.execute("file.openAsSmartObject", json!({"path": path})).unwrap();
    let name = s.active().unwrap().doc.name.clone();
    assert_eq!(reply["name"], name.as_str());
    name
}

#[test]
fn the_number_goes_on_from_the_highest_open_one() {
    let path = write_png("small.png");
    for (open, want) in [
        (&[][..], "small-1"),
        (&["small.png"], "small-1"),
        (&["small-1"], "small-2"),
        (&["small-3"], "small-4"),
        (&["small-1", "small-3"], "small-4"),
        (&["small-9", "small-10"], "small-11"),
        (&["small-4294967296"], "small-4294967297"),
        (&["small-18446744073709551615"], "small-1"),
    ] {
        assert_eq!(opened(&mut with_open(open), &path), want, "with {open:?} open");
    }
}

#[test]
fn each_name_counts_on_its_own() {
    let path = write_png("small.png");
    let others = ["trans-7", "small-x", "small-2-5", "very small-8", "small-", "small-99999999999999999999999"];
    assert_eq!(opened(&mut with_open(&others), &path), "small-1");
}

/// A file from disk that is itself called `small-3` only keeps its own name taken.
#[test]
fn a_file_opened_from_disk_does_not_count() {
    let path = write_png("small.png");
    let mut s = with_open(&["small-3"]);
    s.active_mut().unwrap().path = Some("small-3".into());
    let names: Vec<String> = (0..3).map(|_| opened(&mut s, &path)).collect();
    assert_eq!(names, ["small-1", "small-2", "small-4"]);
}

/// Documents held for a prompt keep their names from the next one, and are numbered again after
/// the highest open document when they are admitted.
#[test]
fn held_documents_get_different_names_above_the_open_ones() {
    let path = write_png("small.png");
    let mut s = with_open(&["small-3"]);
    s.execute("edit.colorSettings", json!({"askOnMissing": true})).unwrap();
    let ids: Vec<u64> = (0..2).map(|_| s.execute("file.openAsSmartObject", json!({"path": path})).unwrap()["held"].as_u64().unwrap()).collect();
    let held: Vec<Document> = ids.into_iter().map(|id| s.take_held_open(id).unwrap().0).collect();
    assert_eq!(held.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["small-4", "small-5"]);
    for doc in held {
        admit_as_smart_object(&mut s, doc);
    }
    let names: Vec<&str> = s.documents().iter().map(|d| d.doc.name.as_str()).collect();
    assert_eq!(names, ["small-3", "small-4", "small-5"]);
}
