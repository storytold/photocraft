//! Which file a raw opened from bytes was read from.

use std::sync::Arc;

use photocraft_doc::DocId;
use photocraft_io::OpenedFile;
use photocraft_raw::testgen::{DngSpec, mosaic, scene};

use super::Session;
use crate::jobs::{JobId, OpenSource, Started};

fn raw(width: usize) -> Vec<u8> {
    let height = 16;
    DngSpec::cfa(width, height, mosaic(&scene(width, height), width, [0, 1, 1, 2], 0, 65535)).build()
}

fn start(s: &mut Session, name: &str, bytes: &Arc<Vec<u8>>, file: Option<OpenedFile>) -> JobId {
    match s.start_open_read_for_user(name, OpenSource::Bytes(Arc::clone(bytes)), file, true).unwrap() {
        Started::Job(job) => job,
        Started::Done(v) => panic!("ran inline: {v}"),
    }
}

fn document(s: &mut Session, job: JobId) -> DocId {
    DocId(s.wait_job(job).unwrap()["docId"].as_u64().unwrap())
}

/// Two raws whose opens finish in the other order each keep their own file; it is given once.
#[test]
fn raws_opened_from_bytes_keep_their_own_files_whichever_finishes_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let read = |name: &str, width| {
        let path = dir.path().join(name);
        std::fs::write(&path, raw(width)).unwrap();
        let (bytes, file) = OpenedFile::read(&path).unwrap();
        (Arc::new(bytes), file.unwrap())
    };
    let ((first, first_file), (second, second_file)) = (read("first.dng", 24), read("second.dng", 32));
    assert_ne!(first_file, second_file);
    let a = start(&mut s, "first.dng", &first, Some(first_file.clone()));
    let b = start(&mut s, "second.dng", &second, Some(second_file.clone()));
    // What the paths lead to by then says nothing about the bytes.
    std::fs::rename(dir.path().join("second.dng"), dir.path().join("first.dng")).unwrap();
    let b = document(&mut s, b);
    let a = document(&mut s, a);
    assert_eq!(s.take_opened_file(b), Some(second_file));
    assert_eq!(s.take_opened_file(a), Some(first_file));
    assert_eq!((s.take_opened_file(a), s.take_opened_file(b)), (None, None));
}

/// Bytes without a file have none, and neither have bytes that are not what the file given with them held.
#[test]
fn a_raw_is_not_taken_for_a_file_its_bytes_did_not_come_from() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.dng");
    std::fs::write(&path, raw(32)).unwrap();
    let (_, other) = OpenedFile::read(&path).unwrap();
    assert!(other.is_some());
    let mut s = crate::session();
    let bytes = Arc::new(raw(24));
    for file in [None, other] {
        let job = start(&mut s, "sample.dng", &bytes, file);
        let document = document(&mut s, job);
        assert_eq!(s.take_opened_file(document), None);
    }
}
