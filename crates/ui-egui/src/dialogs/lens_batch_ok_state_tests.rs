//! #13986: as in the reference application, OK in the batch Lens Correction dialog stays greyed while Source Files is
//! empty or there is no profile (Match Best Profile off and no profile file), and `ui.dialog.confirm` refuses the same
//! cases. The correction checkboxes do not
//! count.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use craft::host::Picked;

use super::lens_batch_layout_tests::{H, opened, set, source_folder};
use super::lens_batch_source_tests::{en, opened_answering, press};
use super::lens_batch_sources::USE;

/// Whether the dialog's OK takes a click.
fn ok_enabled(h: &H) -> bool {
    !h.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled()
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|d| d.id == id)
}

#[test]
fn ok_is_greyed_without_a_source_file_or_with_no_profile() {
    let (mut h, id) = opened();
    assert!(!ok_enabled(&h), "a fresh dialog lists no source");
    let dir = source_folder();
    set(&mut h, id, "input", json!([dir.path().join("a.png")]));
    assert!(ok_enabled(&h), "a listed file and Match Best Profile");
    set(&mut h, id, "matchBestProfile", json!(false));
    assert!(!ok_enabled(&h), "no profile");
    set(&mut h, id, "profilePath", json!("profiles/lens.lcp"));
    assert!(ok_enabled(&h), "a profile file");
    for key in ["correctDistortion", "correctCA", "correctVignette", "autoScale"] {
        set(&mut h, id, key, json!(false));
    }
    assert!(ok_enabled(&h), "the corrections do not count");
    set(&mut h, id, "input", json!([]));
    assert!(!ok_enabled(&h), "the list emptied again");
}

/// Folder mode: a folder's images are sources; a folder without images lists nothing, so OK stays greyed and
/// `ui.dialog.confirm` refuses it.
#[test]
fn a_folder_counts_by_its_images() {
    let (with_image, empty) = (source_folder(), tempfile::tempdir().unwrap());
    std::fs::write(empty.path().join("notes.txt"), "not an image").unwrap();
    let picks = [with_image.path(), empty.path()].map(|dir| Picked::Paths(vec![dir.to_path_buf()]));
    let (mut h, id, _) = opened_answering(picks);
    set(&mut h, id, USE, json!("folder"));
    en(|| press(&mut h, "Browse…"));
    assert!(ok_enabled(&h), "a folder with an image");
    en(|| press(&mut h, "Browse…"));
    assert!(!ok_enabled(&h), "a folder without images");
    let refused = crate::dialogs::testing::confirm(h.state_mut(), id);
    h.run_steps(3);
    assert!(refused.is_err() && is_open(&h, id), "confirm refuses it too: {refused:?}");
}

#[test]
fn confirm_refuses_what_the_greyed_ok_does_and_keeps_the_dialog() {
    let (mut h, id) = opened();
    for (input, best) in [(json!([]), true), (json!(["/tmp/a.png"]), false)] {
        set(&mut h, id, "input", input.clone());
        set(&mut h, id, "matchBestProfile", json!(best));
        let answer = crate::dialogs::testing::confirm(h.state_mut(), id);
        h.run_steps(3);
        assert!(answer.is_err(), "{input} {best}: {answer:?}");
        assert!(is_open(&h, id), "{input} {best}: the dialog stays open");
    }
}
