//! Photomerge and Merge to HDR Pro load a file turned upright even with Preferences › File
//! Handling › Ignore Rotation Metadata on (#25913).

use serde_json::json;

use super::{load_sources, photomerge_memory_budget};

#[test]
fn merge_sources_load_upright_with_ignore_rotation_metadata_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tagged.jpg");
    std::fs::write(&path, crate::file_cmds::tests::landscape_jpeg_tagged_6()).unwrap();
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": "fileHandling.ignoreRotationMetadata", "value": true})).unwrap();
    let p = json!({"paths": [path.to_string_lossy()]});
    for (name, budget) in [("Photomerge", Some(photomerge_memory_budget(&p))), ("Merge to HDR Pro", None)] {
        let (sources, ..) = load_sources(&s, &p, "test", budget).unwrap();
        assert!(sources[0].h > sources[0].w, "{name}: {} x {}", sources[0].w, sources[0].h);
    }
}
