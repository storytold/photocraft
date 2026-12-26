//! File › Open as Smart Object numbers a new document after the highest open one (#28389).

use super::*;

/// The path of a test file; removes the file's folder when it goes out of scope, also when the
/// test panics.
struct TestFile(std::path::PathBuf);

impl TestFile {
    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn write_png(name: &str) -> TestFile {
    // A folder of its own for each file: the tests run at the same time and write the same name.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("photocraft-open-as-so-number-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Rgb, vec![90; 48]).unwrap();
    let file = TestFile(dir.join(name));
    std::fs::write(&file.0, photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    file
}

/// A session with an untitled document open under each of `names`.
fn with_open(names: &[&str]) -> Session {
    let mut s = crate::session();
    for name in names {
        s.execute("file.new", json!({"width": 4, "height": 4, "name": name})).unwrap();
    }
    s
}

/// The name `file` opens under, which the reply and the open document must agree on.
fn opened(s: &mut Session, file: &TestFile) -> String {
    let reply = s.execute("file.openAsSmartObject", json!({"path": file.path()})).unwrap();
    let name = s.active().unwrap().doc.name.clone();
    assert_eq!(reply["name"], name.as_str());
    name
}

#[test]
fn the_number_goes_on_from_the_highest_open_one() {
    let file = write_png("small.png");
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
        assert_eq!(opened(&mut with_open(open), &file), want, "with {open:?} open");
    }
}

#[test]
fn each_name_counts_on_its_own() {
    let file = write_png("small.png");
    let others = ["trans-7", "small-x", "small-2-5", "very small-8", "small-", "small-99999999999999999999999"];
    assert_eq!(opened(&mut with_open(&others), &file), "small-1");
}

/// A file from disk that is itself called `small-3` only keeps its own name taken.
#[test]
fn a_file_opened_from_disk_does_not_count() {
    let file = write_png("small.png");
    let mut s = with_open(&["small-3"]);
    s.active_mut().unwrap().path = Some("small-3".into());
    let names: Vec<String> = (0..3).map(|_| opened(&mut s, &file)).collect();
    assert_eq!(names, ["small-1", "small-2", "small-4"]);
}

/// Documents held for a prompt keep their names from the next one, and are numbered again after
/// the highest open document when they are admitted, in the order they are: a cancelled one leaves
/// no gap.
#[test]
fn held_documents_get_different_names_above_the_open_ones() {
    let file = write_png("small.png");
    // Which of the two held documents are admitted, in order, and the names those get.
    for (admitted, want) in [(&[0, 1][..], &["small-4", "small-5"][..]), (&[1, 0], &["small-4", "small-5"]), (&[1], &["small-4"])] {
        let mut s = with_open(&["small-3"]);
        s.execute("edit.colorSettings", json!({"askOnMissing": true})).unwrap();
        let ids: Vec<u64> = (0..2).map(|_| s.execute("file.openAsSmartObject", json!({"path": file.path()})).unwrap()["held"].as_u64().unwrap()).collect();
        let held: Vec<Document> = ids.into_iter().map(|id| s.take_held_open(id).unwrap().0).collect();
        assert_eq!(held.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["small-4", "small-5"]);
        for (&i, want) in admitted.iter().zip(want) {
            let (id, index) = (held[i].id, admit_as_smart_object(&mut s, held[i].clone()));
            let doc = &s.documents()[index].doc;
            assert_eq!((doc.id, doc.name.as_str()), (id, *want), "admitting {admitted:?}");
        }
        assert_eq!(s.documents().len(), 1 + admitted.len());
    }
}
