//! #28449: a plain Save keeps the merged image a PSD has or lacks, whatever the preference.

use super::*;
use crate::prefs::Ask;

fn tmp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("photocraft-28449-{}-", std::process::id())).tempdir().unwrap()
}

/// A layered file named `name`, with or without the real merged image.
fn layered(dir: &tempfile::TempDir, name: &str, merged: bool) -> String {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let path = dir.path().join(name).to_string_lossy().into_owned();
    save_doc(&s.active().unwrap().doc, &path, SaveOpts { psd_maximize_compatibility: merged, ..Default::default() }).unwrap();
    path
}

/// What the file at `path` says about its merged image.
fn has_merged(path: &str) -> bool {
    craft_psd::PsdFile::from_bytes(&std::fs::read(path).unwrap()).unwrap().has_real_merged_data().unwrap()
}

fn choice(s: &Session) -> Option<bool> {
    s.active().unwrap().doc.file_encoding.psd_merged_image
}

#[test]
fn an_opened_psd_knows_its_choice_and_a_psb_follows_the_preference() {
    let dir = tmp();
    for merged in [true, false] {
        for (name, want) in [("a.psd", Some(merged)), ("a.psb", None)] {
            let path = layered(&dir, name, merged);
            assert_eq!(has_merged(&path), merged, "{name}");
            let mut s = crate::session();
            s.execute("file.openAs", json!({"path": path})).unwrap();
            assert_eq!(choice(&s), want, "{name} with a merged image: {merged}");
        }
    }
}

#[test]
fn a_saves_choice_outlives_undo_and_only_a_psd_makes_one() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for (path, merged, want) in [("a.psd", false, Some(false)), ("a.psb", false, None), ("a.psd", true, Some(true)), ("a.psb", true, None)] {
        let st = s.active_mut().unwrap();
        st.note_merged_image(path, merged);
        st.note_merged_image("a.pcraft", !merged);
        st.note_merged_image("a.tif", !merged);
        assert_eq!(choice(&s), want, "{path}");
        assert!(s.undo());
        assert_eq!(choice(&s), want, "{path}: after Undo");
        assert!(s.redo());
        assert_eq!(choice(&s), want, "{path}: after Redo");
    }
}

#[test]
fn batch_save_and_close_keeps_each_files_choice() {
    let dir = tmp();
    for (preference, explicit) in [(Ask::Never, None), (Ask::Ask, None), (Ask::Always, None), (Ask::Always, Some(false)), (Ask::Never, Some(true))] {
        let inputs = [layered(&dir, "with.psd", true), layered(&dir, "without.psd", false)];
        let mut s = crate::session();
        s.prefs.edit(|p| p.file_handling.maximize_psd_compatibility = preference);
        let mut params = json!({"input": inputs, "destination": "saveAndClose", "steps": [["layer.new.layer", {}]]});
        if let Some(merged) = explicit {
            params["maximizeCompatibility"] = json!(merged);
        }
        s.execute("file.automate.batch", params).unwrap();
        for (path, own) in inputs.iter().zip([true, false]) {
            let mut saved = crate::session();
            saved.execute("file.openAs", json!({"path": path})).unwrap();
            assert_eq!(saved.active().unwrap().doc.layers.len(), 3, "{path} was written");
            assert_eq!(has_merged(path), explicit.unwrap_or(own), "{path} on {preference:?}, explicit {explicit:?}");
        }
    }
}
