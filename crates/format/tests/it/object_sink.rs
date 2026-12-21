use std::collections::HashMap;
use std::sync::Arc;

use crate::common::rich_doc;
use photocraft_color::{ColorMode, SampleType};
use photocraft_format::*;

#[derive(Default)]
struct MemorySink {
    objects: HashMap<String, Vec<u8>>,
    manifest: Option<Vec<u8>>,
    capacity: Option<usize>,
    taken: usize,
    commits: usize,
}

impl ObjectSink for MemorySink {
    fn has(&mut self, path: &str) -> Result<bool> {
        Ok(self.objects.contains_key(path))
    }
    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<bool> {
        if self.capacity.is_some_and(|cap| self.taken >= cap) {
            return Ok(false);
        }
        self.taken += 1;
        self.objects.insert(path.to_owned(), bytes);
        Ok(true)
    }
    fn commit_manifest(&mut self, bytes: &[u8]) -> Result<()> {
        self.commits += 1;
        self.manifest = Some(bytes.to_vec());
        Ok(())
    }
}

impl ByteSource for MemorySink {
    fn get(&self, path: &str, max: usize) -> photocraft_format::Result<Vec<u8>> {
        let bytes = if path == "manifest.json" { self.manifest.clone() } else { self.objects.get(path).cloned() };
        let bytes = bytes.ok_or_else(|| FormatError::Corrupt(format!("missing {path}")))?;
        if bytes.len() > max {
            return Err(FormatError::LimitExceeded(format!("{path} is {} bytes", bytes.len())));
        }
        Ok(bytes)
    }
}

fn save_all(writer: &mut PcraftWriter, doc: &Arc<photocraft_doc::Document>, sink: &mut MemorySink, budget: usize) -> SaveStats {
    let mut save = writer.begin_sink_save(Arc::clone(doc)).expect("begin");
    for _ in 0..=save.remaining() {
        sink.taken = 0;
        if let Some(stats) = save.step(sink, budget).expect("step") {
            return stats;
        }
    }
    panic!("the save never finished");
}

#[test]
fn a_sink_save_loads_back_and_the_manifest_comes_last() {
    let doc = Arc::new(rich_doc(ColorMode::Rgb, SampleType::U8));
    let mut sink = MemorySink::default();
    let mut writer = PcraftWriter::new();
    let mut save = writer.begin_sink_save(Arc::clone(&doc)).expect("begin");
    assert!(save.step(&mut sink, 0).expect("zero budget").is_none());
    assert!(sink.objects.is_empty());
    for _ in 0..=save.remaining() {
        assert!(sink.manifest.is_none());
        let before = sink.objects.len();
        let result = save.step(&mut sink, 1).expect("step");
        assert!(sink.objects.len() <= before + 1);
        if result.is_some() {
            break;
        }
    }
    assert!(save.step(&mut sink, 1).expect("complete").is_some());
    assert_eq!(sink.commits, 1);
    let loaded = load_bytes_source(&sink, &LoadOptions::default()).expect("load");
    assert_eq!(loaded.size, doc.size);
    assert_eq!(loaded.layers.len(), doc.layers.len());
}

#[test]
fn a_second_sink_save_of_the_same_document_writes_no_tiles() {
    let doc = Arc::new(rich_doc(ColorMode::Rgb, SampleType::U8));
    let mut sink = MemorySink::default();
    let mut writer = PcraftWriter::new();
    let first = save_all(&mut writer, &doc, &mut sink, 4);
    assert!(first.tiles_written > 0, "the first save stores the tiles");
    let second = save_all(&mut writer, &doc, &mut sink, 4);
    assert_eq!(second.tiles_written, 0, "unchanged tiles are already stored");
    assert_eq!(second.tiles_reused, first.tiles_written);
}

#[test]
fn a_full_sink_holds_the_object_for_the_next_step() {
    let doc = Arc::new(rich_doc(ColorMode::Rgb, SampleType::U8));
    let mut sink = MemorySink { capacity: Some(1), ..Default::default() };
    let mut writer = PcraftWriter::new();
    let stats = save_all(&mut writer, &doc, &mut sink, usize::MAX);
    assert_eq!(sink.objects.len(), stats.tiles_written + stats.blobs_written, "every object was stored exactly once");
    assert!(load_bytes_source(&sink, &LoadOptions::default()).is_ok());
}
